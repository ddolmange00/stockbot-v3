"""시장 중립 실시간 1분봉 집계 계약.

KIS WebSocket 파서는 검증된 체결만 :class:`TradeTick` 으로 넘긴다. 이 모듈은 시장 현지 시각,
정규장, 순서, 중복, 누적거래량 delta, 부분봉을 한 자리에서 강제하고 atomic JSON만 내보낸다.
대시보드는 이 파일을 읽을 뿐 KIS 키나 네트워크 능력을 갖지 않는다.
"""
from __future__ import annotations

from dataclasses import dataclass, field
from datetime import UTC, datetime, time
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from trade.shared.paths import live_chart_bars_path
from trade.shared.utils.atomic_json import write_json

SCHEMA_VERSION = "live_chart_bars.v1"
_TZ = {"KR": ZoneInfo("Asia/Seoul"), "US": ZoneInfo("America/New_York")}
_SESSION = {"KR": (time(9, 0), time(15, 30)), "US": (time(9, 30), time(16, 0))}


@dataclass(frozen=True)
class TradeTick:
    market: str
    symbol: str
    occurred_at: datetime
    price: float
    size: float | None
    cumulative_volume: float | None
    source: str
    event_id: str | None = None
    session: str = "REGULAR"


@dataclass(frozen=True)
class IngestResult:
    accepted: bool
    reason: str


@dataclass
class LiveMinuteBar:
    started_at: datetime
    open: float
    high: float
    low: float
    close: float
    volume: float
    session: str
    complete: bool = False

    def to_dict(self) -> dict[str, Any]:
        return {
            "time": self.started_at.isoformat(), "open": self.open, "high": self.high,
            "low": self.low, "close": self.close, "volume": self.volume,
            "session": self.session,
            "complete": self.complete,
        }


@dataclass
class _Series:
    market: str
    symbol: str
    source: str
    bars: list[LiveMinuteBar] = field(default_factory=list)
    last_tick_at: datetime | None = None
    last_cumulative: float | None = None
    event_ids: set[str] = field(default_factory=set)


class LiveChartBook:
    def __init__(self, *, stale_after_seconds: float = 15.0, max_bars: int = 480) -> None:
        self._series: dict[tuple[str, str], _Series] = {}
        self._stale_after = stale_after_seconds
        self._max_bars = max_bars

    def ingest(self, tick: TradeTick) -> IngestResult:
        market = str(tick.market).upper()
        symbol = str(tick.symbol).strip().upper()
        if market not in _TZ or not symbol or tick.occurred_at.tzinfo is None:
            return IngestResult(False, "INVALID_IDENTITY")
        if not (tick.price > 0):
            return IngestResult(False, "INVALID_PRICE")
        local = tick.occurred_at.astimezone(_TZ[market])
        session = str(tick.session or "").upper()
        opened, closed = _SESSION[market]
        in_regular = opened <= local.time().replace(tzinfo=None) < closed
        supported = (
            session in {"REGULAR", "NXT"} if market == "KR"
            else session in {"DAY", "PRE", "REGULAR", "AFTER"}
        )
        if local.weekday() >= 5 or not supported:
            return IngestResult(False, "OUTSIDE_SESSION")
        if session == "REGULAR" and not in_regular:
            return IngestResult(False, "OUTSIDE_SESSION")

        key = (market, symbol)
        series = self._series.setdefault(key, _Series(market, symbol, tick.source))
        event_id = tick.event_id or (
            f"{tick.occurred_at.astimezone(UTC).isoformat()}|{tick.price}|{tick.size}|{tick.cumulative_volume}"
        )
        if event_id in series.event_ids:
            return IngestResult(False, "DUPLICATE")
        if series.last_tick_at is not None and tick.occurred_at < series.last_tick_at:
            return IngestResult(False, "OUT_OF_ORDER")

        volume = 0.0
        if tick.size is not None and tick.size >= 0:
            volume = tick.size
        elif tick.cumulative_volume is not None:
            if series.last_cumulative is not None and tick.cumulative_volume >= series.last_cumulative:
                volume = tick.cumulative_volume - series.last_cumulative
            series.last_cumulative = tick.cumulative_volume
        if tick.cumulative_volume is not None:
            series.last_cumulative = tick.cumulative_volume

        bucket = local.replace(second=0, microsecond=0)
        if not series.bars or series.bars[-1].started_at != bucket:
            if series.bars:
                series.bars[-1].complete = True
            series.bars.append(LiveMinuteBar(
                bucket, tick.price, tick.price, tick.price, tick.price, volume, session,
            ))
            series.bars[:] = series.bars[-self._max_bars:]
        else:
            bar = series.bars[-1]
            bar.high = max(bar.high, tick.price)
            bar.low = min(bar.low, tick.price)
            bar.close = tick.price
            bar.volume += volume
        series.last_tick_at = tick.occurred_at
        series.event_ids.add(event_id)
        if len(series.event_ids) > self._max_bars * 100:
            series.event_ids = {event_id}
        return IngestResult(True, "ACCEPTED")

    def snapshot(self, *, now: datetime | None = None) -> dict[str, Any]:
        moment = now or datetime.now(UTC)
        rows: list[dict[str, Any]] = []
        for key in sorted(self._series):
            series = self._series[key]
            if series.last_tick_at is None:
                continue
            age = max(0.0, (moment - series.last_tick_at).total_seconds())
            rows.append({
                "market": series.market, "symbol": series.symbol, "interval": "1m",
                "source": series.source, "as_of_utc": series.last_tick_at.astimezone(UTC).isoformat(),
                "age_sec": round(age, 3),
                "freshness": "LIVE" if age <= self._stale_after else "STALE",
                "bars": [bar.to_dict() for bar in series.bars],
            })
        return {"schema_version": SCHEMA_VERSION, "generated_at_utc": moment.isoformat(), "series": rows}

    def save(self, state_dir: str | Path | None = None, *, now: datetime | None = None) -> Path:
        path = live_chart_bars_path(state_dir)
        write_json(path, self.snapshot(now=now))
        return path
