"""raw 응답 → `bars` 14 열 dict (`rust/stock-domain/src/arrow_schema.rs::bars_schema`).

이 모듈은 bars **계약**만 안다. provider 별 필드 이름은 호출자가 넘긴다.

세 가지 규칙이 이 파일의 전부다.

1. **가격은 정수 틱 + `price_scale`** 이다. 원문이 문자열이므로 `Decimal` 로 필요한 소수 자릿수를
   정확히 세고 정수로 옮긴다 — `float` 를 거치면 반올림이 어디서 생겼는지 증명할 수 없다.
2. **`ts_ns` 는 거래일 정규장 개장 시각**이다(KR 09:00 KST · US 09:30 ET). 봉 라벨은 구간 시작
   (`stock_data::resample::BarLabel::Start`)이고, 날짜만 아는 값을 00:00 으로 찍는 것은 금지다
   (`plan/impl/IMP-50-DATA.md` §13). 규칙·상수는 `rust/stock-data/src/calendar/session.rs`
   (`KR_CONTINUOUS_OPEN` = 09:00 · `US_REGULAR_OPEN` = 09:30)와 `rust/stock-migrate/src/bars.rs`
   `session_open_ns` 와 같다.
3. **`pit_available_at_ns` 는 응답 수신 완료 시각**이다. 일봉은 장 마감 후 발행되므로 거래일
   00:00 도, 개장 시각도 "알려진 순간"이 아니다.
4. **lake 세대는 델타가 아니라 스냅샷**이다. `D1` 파티션은 한 달(`stock_domain::lake::bars_period`)
   이므로 같은 달의 앞선 거래일이 같은 파티션에 이미 있다 — `merge_with_committed` 가 기존 행과
   합쳐 전체를 다시 쓴다.

행의 나머지 계약(열 집합·`quality` 어휘·봉 기하·scale 상한·market 일치)은
`stockcore.lake_commit_bars` 가 커밋 직전에 강제한다. 여기서 다시 쓰지 않는다.
"""

from __future__ import annotations

from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
from datetime import datetime
from decimal import Decimal, InvalidOperation
from typing import Any
from zoneinfo import ZoneInfo

#: `bars_schema` 14 열, 선언 순서.
BARS_COLUMNS: tuple[str, ...] = (
    "instrument_id",
    "market",
    "ts_ns",
    "open",
    "high",
    "low",
    "close",
    "price_scale",
    "volume",
    "turnover",
    "pit_available_at_ns",
    "quality",
    "source_id",
    "revision",
)

#: 파티션 안에서 봉 하나를 가리키는 키(`IMP-50-DATA.md` §8). market·timeframe·기간은 파티션
#: 경로가 담당하므로 남는 축은 이 셋이다. `rust/stock-py/src/lake_io.rs::BARS_KEY_COLUMNS` 와 같다.
BARS_KEY_COLUMNS: tuple[str, ...] = ("instrument_id", "ts_ns", "revision")

#: 계약 품질 어휘 중 이 정규화기가 쓰는 둘(`stock_domain::quality::Quality`).
QUALITY_HEALTHY = "HEALTHY"
QUALITY_DEGRADED = "DEGRADED"

#: 시장별 정규장 개장 (시, 분) + IANA 존. `calendar/session.rs` 상수의 사본이 아니라 같은 사실을
#: Python 에서 말한 것이고, 값이 갈라지면 `test_krx_daily_normalize.py` 의 손계산 epoch 가 깨진다.
_SESSION_OPEN: dict[str, tuple[int, int, str]] = {
    "KR": (9, 0, "Asia/Seoul"),
    "US": (9, 30, "America/New_York"),
}

_NS_PER_SECOND = 1_000_000_000


class NormalizeError(ValueError):
    """행 계약 위반. 메시지에 리스트 위치와 종목을 담는다."""


class BarConflictError(ValueError):
    """이미 커밋된 봉과 키는 같은데 값이 다르다.

    정정은 조용한 덮어쓰기가 아니라 `revision` 을 올린 새 행이다(`IMP-50-DATA.md` §9). 같은
    (instrument, ts, revision) 을 다른 값으로 다시 쓰면 그 봉을 읽고 내린 과거 결정이 재현되지
    않는다.
    """


@dataclass
class NormalizedBars:
    """정규화 결과.

    버려진 행을 숫자로 남기는 이유: 스냅샷이 짧아진 사실이 manifest 에 남지 않으면 부분 수집이
    완전 수집처럼 보인다.
    """

    rows: list[dict[str, Any]] = field(default_factory=list)
    #: 시세·거래량이 모두 0 인 종목(= 그날 체결 없음). 0 을 가격으로 쓰지 않으려고 제외한다.
    no_trade_symbols: list[str] = field(default_factory=list)
    #: `quality = DEGRADED` 로 기록된 행 수(선택 필드 결손).
    degraded_rows: int = 0


@dataclass(frozen=True)
class MergedBars:
    """기존 세대 + 이번 수집을 합친 결과."""

    #: 커밋할 전체 스냅샷, `BARS_KEY_COLUMNS` 순 정렬.
    rows: list[dict[str, Any]]
    #: 이미 커밋돼 있어 첫 관측 `pit_available_at_ns` 를 유지한 행 수.
    carried_pit_rows: int
    #: 이번 수집이 새로 넣은 행 수. 0 이면 스냅샷이 기존 세대와 완전히 같다.
    added_rows: int


def _bar_key(row: Mapping[str, Any], what: str) -> tuple[Any, ...]:
    if set(row) != set(BARS_COLUMNS):
        missing = sorted(set(BARS_COLUMNS) - set(row))
        extra = sorted(set(row) - set(BARS_COLUMNS))
        raise NormalizeError(f"{what} 의 열 집합이 bars 계약과 다르다: 누락 {missing} · 잉여 {extra}")
    return tuple(row[column] for column in BARS_KEY_COLUMNS)


def merge_with_committed(
    committed: Sequence[Mapping[str, Any]],
    fetched: Sequence[Mapping[str, Any]],
) -> MergedBars:
    """이미 커밋된 행과 이번 수집 행의 합집합. lake 세대 = **스냅샷**이기 때문이다.

    파티션이 기간(`D1` = 한 달)이면 같은 파티션에 같은 달의 앞선 거래일이 이미 들어 있다. 다음
    세대에 이번 날짜만 쓰면 그 세대는 앞선 날들을 **지운다** — 세대는 델타가 아니라 스냅샷이다
    (`rust/stock-lake` LakeWriter 와 같은 규약).

    두 규칙이 전부다.

    1. 이미 있는 키는 커밋된 행을 그대로 둔다. `pit_available_at_ns` 는 "이 값이 우리에게
       **알려진** 순간"이라 같은 봉을 다시 받아도 옮겨가지 않는다. 이 규칙이 없으면 단순
       재실행이 매번 다른 바이트를 만들어 lake 가 `RetryContentMismatch` 로 거부한다.
    2. 같은 키인데 `pit_available_at_ns` 말고 다른 값이 달라졌으면 [`BarConflictError`] 다.
       누적 커밋은 새 바이트라 lake 의 재시도 검증에 걸리지 않으므로, 이 검사가 조용한
       덮어쓰기를 막는 유일한 지점이다.
    """
    prior: dict[tuple[Any, ...], Mapping[str, Any]] = {}
    for index, row in enumerate(committed):
        key = _bar_key(row, f"커밋된 행[{index}]")
        if key in prior:
            raise BarConflictError(f"커밋된 세대에 중복 키가 있다: {key}")
        prior[key] = row

    merged: dict[tuple[Any, ...], Mapping[str, Any]] = dict(prior)
    seen: set[tuple[Any, ...]] = set()
    carried = 0
    added = 0
    for index, row in enumerate(fetched):
        key = _bar_key(row, f"rows[{index}]")
        if key in seen:
            raise BarConflictError(f"rows[{index}]: 이번 수집 안에 같은 키가 두 번 있다: {key}")
        seen.add(key)
        known = prior.get(key)
        if known is None:
            merged[key] = row
            added += 1
            continue
        differing = sorted(
            column
            for column in BARS_COLUMNS
            if column != "pit_available_at_ns" and row[column] != known[column]
        )
        if differing:
            detail = ", ".join(
                f"{column}: 커밋됨 {known[column]!r} → 수집 {row[column]!r}" for column in differing
            )
            raise BarConflictError(
                f"rows[{index}] {key} 는 이미 커밋돼 있고 값이 다르다 ({detail}) — "
                "정정은 revision 을 올린 새 행이다"
            )
        carried += 1

    return MergedBars(
        rows=[dict(merged[key]) for key in sorted(merged)],
        carried_pit_rows=carried,
        added_rows=added,
    )


def session_open_ns(market: str, date_iso: str) -> int:
    """거래일 정규장 개장 시각(UTC ns).

    개장 시각이 그 날짜에 존재하지 않거나 모호하면(DST 경계) 값을 고르지 않고 오류다 — 한쪽을
    고르는 순간 그것은 데이터가 아니라 가정이다.
    """
    try:
        hour, minute, tz_name = _SESSION_OPEN[market]
    except KeyError:
        raise NormalizeError(f"개장 시각을 모르는 market: {market}") from None
    day = datetime.strptime(date_iso, "%Y-%m-%d").date()
    zone = ZoneInfo(tz_name)
    local = datetime(day.year, day.month, day.day, hour, minute, tzinfo=zone)
    # fold=1 과 UTC 오프셋이 다르면 그 지역 시각이 두 번 존재한다(DST 종료).
    if local.utcoffset() != local.replace(fold=1).utcoffset():
        raise NormalizeError(f"{date_iso} {hour:02d}:{minute:02d} {tz_name} 은 모호한 시각이다")
    return int(local.timestamp()) * _NS_PER_SECOND


def decimal_of(text: str, what: str) -> Decimal:
    """`"1,234.5"` → `Decimal("1234.5")`. 비수치는 오류(0 대체 금지)."""
    cleaned = text.replace(",", "").strip()
    if not cleaned:
        raise NormalizeError(f"{what} 가 비어 있다")
    try:
        return Decimal(cleaned)
    except InvalidOperation:
        raise NormalizeError(f"{what} 가 수치가 아니다: {text!r}") from None


def price_scale_of(values: Sequence[Decimal]) -> int:
    """이 값들을 정수로 옮기는 데 필요한 최소 소수 자릿수."""
    scale = 0
    for value in values:
        exponent = value.as_tuple().exponent
        if not isinstance(exponent, int):  # NaN·Infinity 는 exponent 가 문자열이다
            raise NormalizeError(f"가격이 유한수가 아니다: {value}")
        scale = max(scale, -exponent if exponent < 0 else 0)
    return scale


def raw_at_scale(value: Decimal, scale: int, what: str) -> int:
    """`Decimal` → scale 자리 정수 틱. 자릿수가 모자라 값이 바뀌면 오류."""
    shifted = value.scaleb(scale)
    if shifted != shifted.to_integral_value():
        raise NormalizeError(f"{what} 가 scale {scale} 에서 정수가 아니다: {value}")
    return int(shifted)


def integer_of(text: str, what: str) -> int:
    """거래량·거래대금 → 정수. 소수 주식 수는 KR/US 일봉에서 손상된 원문이다."""
    value = decimal_of(text, what)
    if value != value.to_integral_value():
        raise NormalizeError(f"{what} 가 정수가 아니다: {text!r}")
    return int(value)


def bars_row(
    *,
    instrument_id: str,
    market: str,
    ts_ns: int,
    prices: Mapping[str, Decimal],
    volume: int,
    turnover: int | None,
    pit_available_at_ns: int,
    quality: str,
    source_id: str,
    revision: int = 0,
) -> dict[str, Any]:
    """검증된 값들 → `bars` 14 열 dict.

    `prices` 는 `open/high/low/close` 4개이며, `price_scale` 은 넷을 모두 정확히 표현하는 최소
    자릿수로 이 함수가 정한다(행마다 독립 — 열이 행별 scale 을 갖는다).
    """
    missing = {"open", "high", "low", "close"} - set(prices)
    if missing:
        raise NormalizeError(f"{instrument_id}: 가격 누락 {sorted(missing)}")
    scale = price_scale_of([prices["open"], prices["high"], prices["low"], prices["close"]])
    row = {
        "instrument_id": instrument_id,
        "market": market,
        "ts_ns": ts_ns,
        "open": raw_at_scale(prices["open"], scale, f"{instrument_id} open"),
        "high": raw_at_scale(prices["high"], scale, f"{instrument_id} high"),
        "low": raw_at_scale(prices["low"], scale, f"{instrument_id} low"),
        "close": raw_at_scale(prices["close"], scale, f"{instrument_id} close"),
        "price_scale": scale,
        "volume": volume,
        "turnover": turnover,
        "pit_available_at_ns": pit_available_at_ns,
        "quality": quality,
        "source_id": source_id,
        "revision": revision,
    }
    if set(row) != set(BARS_COLUMNS):
        raise NormalizeError(f"{instrument_id}: 열 집합이 bars 계약과 다르다")
    return row


__all__ = [
    "BARS_COLUMNS",
    "BARS_KEY_COLUMNS",
    "QUALITY_DEGRADED",
    "QUALITY_HEALTHY",
    "BarConflictError",
    "MergedBars",
    "NormalizeError",
    "NormalizedBars",
    "bars_row",
    "decimal_of",
    "integer_of",
    "merge_with_committed",
    "price_scale_of",
    "raw_at_scale",
    "session_open_ns",
]
