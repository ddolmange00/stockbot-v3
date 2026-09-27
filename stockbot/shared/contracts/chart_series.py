"""Immutable OHLCV chart series shared by decision and human surfaces."""
from __future__ import annotations

import hashlib
import json
import math
import re
from collections.abc import Callable
from dataclasses import dataclass
from datetime import datetime
from enum import StrEnum
from functools import lru_cache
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


# ASCII digits only: ``strptime`` accepts other Unicode digits, but they never re-format to the label.
_CANONICAL_LABEL = re.compile(r"([0-9]{4})-([0-9]{2})-([0-9]{2})(?: ([0-9]{2}):([0-9]{2}))?")


@lru_cache(maxsize=65_536)
def _is_canonical_label(label: str) -> bool:
    """Fast path of the label check: True only for a label ``strptime`` accepts **and** that
    re-formats to itself — zero-padded fields matching the format of the label's length, a real
    calendar date and time. Anything else (False) takes the original ``strptime`` path, which
    raises the same errors as before. A pure function of the string, so memoized: one analysis
    builds ~10k bars over a few thousand distinct labels (1m/5m/15m share them)."""
    match = _CANONICAL_LABEL.fullmatch(label)
    if match is None or (len(label) == 16) != (match.group(4) is not None):
        return False
    year, month, day, hour, minute = (int(part) if part else 0 for part in match.groups())
    try:
        datetime(year, month, day, hour, minute)
    except ValueError:
        return False
    return True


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
        if not _is_canonical_label(label):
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


# ``bar_set_id`` 는 :func:`stockbot.analysis.build_chart_series._assemble` 가
# ``as_of``(스캔 벽시계 컷오프)까지 포함해 해시한 값이라, **완결봉이 한 개도 바뀌지 않아도**
# 스캔마다 새 id 가 발행된다(2026-09-04 실측: 067290 의 731봉·메타가 byte 동일한데 21:30Z·
# 23:30Z·00:15Z·01:00Z·02:30Z 다섯 스캔이 서로 다른 bar_set_id 를 발행). 따라서 id 문자열
# 동등성은 "같은 봉을 봤다"를 뜻하지 않는다. 아래 두 함수가 **봉 집합 자체의 동일성**(as_of 제외)
# 을 판정하는 단일 출처이며, 승인 정합의 bar identity 비교는 전부 이것을 통과해야 한다.
BAR_SET_IDENTITY_FIELDS = (
    "symbol", "market", "interval", "adjusted", "timezone", "session", "source", "gap_count",
)


def bar_set_content_id(series: ChartSeries) -> str:
    """``as_of`` 를 제외한 봉 집합의 content address.

    두 시계열이 같은 값을 내면 **완전히 같은 봉 집합**(같은 심볼·시장·입도·수정주가 기준·
    세션·소스·봉 전량)이다. ``bar_set_id`` 와 달리 발행 시각에 오염되지 않는다.
    """
    if not isinstance(series, ChartSeries):
        raise ChartSeriesContractError("series must be ChartSeries")
    content = {
        **{field: getattr(series, field) for field in BAR_SET_IDENTITY_FIELDS},
        "bars": [item.to_dict() for item in series.bars],
    }
    digest = hashlib.sha256(json.dumps(
        content, sort_keys=True, ensure_ascii=False, separators=(",", ":")
    ).encode("utf-8")).hexdigest()[:24]
    return f"barset_{digest}"


class BarRevisionMatch(StrEnum):
    """두 ``bar_set_id`` 가 같은 봉 집합을 가리키는지에 대한 판정."""

    SAME_REVISION = "SAME_REVISION"
    """id 문자열이 같다 — 같은 발행본."""

    SAME_BAR_SET = "SAME_BAR_SET"
    """id 는 다르지만 봉 전량과 시계열 신원이 동일하다(발행 시각만 다른 별칭)."""

    DIFFERENT_BAR_SET = "DIFFERENT_BAR_SET"
    """봉 또는 시계열 신원이 실제로 다르다 — 다른 시장 상태."""

    UNRESOLVED = "UNRESOLVED"
    """한쪽 이상의 revision 을 저장소에서 읽을 수 없어 판정 불가(정상으로 강등 금지)."""


def compare_bar_revisions(
    left: object,
    right: object,
    *,
    load_bar_set: Callable[[str], ChartSeries | None],
) -> BarRevisionMatch:
    """두 revision 이 같은 봉 집합인지 판정한다(bar identity 비교의 SSOT).

    ``load_bar_set`` 은 revision id 로 영속된 시계열을 돌려주는 조회자다(부재는 ``None``).
    조회 실패·부재는 :attr:`BarRevisionMatch.UNRESOLVED` 로 정직하게 남기고 절대
    "같다"로 강등하지 않는다.
    """
    if not isinstance(left, str) or not isinstance(right, str) or not left or not right:
        return BarRevisionMatch.UNRESOLVED
    if left == right:
        return BarRevisionMatch.SAME_REVISION
    try:
        left_series = load_bar_set(left)
        right_series = load_bar_set(right)
    except (OSError, TypeError, ValueError):
        return BarRevisionMatch.UNRESOLVED
    if left_series is None or right_series is None:
        return BarRevisionMatch.UNRESOLVED
    return (
        BarRevisionMatch.SAME_BAR_SET
        if bar_set_content_id(left_series) == bar_set_content_id(right_series)
        else BarRevisionMatch.DIFFERENT_BAR_SET
    )


__all__ = [
    "BAR_SET_IDENTITY_FIELDS", "CHART_SERIES_SCHEMA_VERSION", "BarRevisionMatch",
    "ChartBar", "ChartSeries", "ChartSeriesContractError", "bar_set_content_id",
    "compare_bar_revisions", "is_intraday_interval", "parse_chart_series",
]
