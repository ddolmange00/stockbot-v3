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
5. **정정은 새 revision** 이다. 같은 원천이 같은 봉을 다른 값으로 다시 주면 기존 행은 그대로 두고
   `revision = 최신 + 1` 행을 이번 수신 시각(`pit_available_at_ns`)으로 덧붙인다(`IMP-50-DATA.md` §8·§9,
   `plan/S8.md` IN-0055). 다른 원천의 다른 값은 정정이 아니라 충돌이고 이긴 쪽을 고르지 않는다(§15).
6. **체결 없음과 결손은 다른 사실**이다(IMP-50 §8). `bars.v1` 가격 열은 non-nullable 이라 체결 없는
   봉은 행이 될 수 없으므로, 그 사실은 같은 커밋의 generation 계보(`source_revisions`)에 표지로
   남는다 — `id-scheme:` 표지와 같은 자리(`coverage_marker`·`bar_status_marker`). job manifest 가
   아니라 세대 자체가 말하므로 lake reader 가 job 기록 없이 읽는다.

행의 나머지 계약(열 집합·`quality` 어휘·봉 기하·scale 상한·market 일치)은
`stockcore.lake_commit_bars` 가 커밋 직전에 강제한다. 여기서 다시 쓰지 않는다.
"""

from __future__ import annotations

import hashlib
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

#: 시장별 정규장 완료 (시, 분) + IANA 존 — 일봉이 확정되는 시각. `calendar/session.rs`
#: `KR_SESSION_COMPLETE`(15:30, 종가 단일가 포함) · `US_REGULAR_CLOSE`(16:00). 조기폐장일(13:00 ET)은
#: 이 값보다 이르므로 이 시각을 쓰는 검사는 더 엄격한 쪽이다.
_SESSION_CLOSE: dict[str, tuple[int, int, str]] = {
    "KR": (15, 30, "Asia/Seoul"),
    "US": (16, 0, "America/New_York"),
}

_NS_PER_SECOND = 1_000_000_000

#: 봉 상태 어휘 — `rust/stock-provider/src/aggregate.rs` `BarStatus` 코드와 같다. 행이 있는 봉이
#: `TRADED` 이고, 나머지 둘은 행이 될 수 없어 계보 표지로만 존재한다.
BAR_STATUS_NO_TRADE = "NO_TRADE"
BAR_STATUS_MISSING = "MISSING"
BAR_STATUSES = frozenset({BAR_STATUS_NO_TRADE, BAR_STATUS_MISSING})
#: 계보 표지 접두. `stock_symbol::ID_SCHEME_MARKER_PREFIX`(`id-scheme:`)와 같은 방식이다.
COVERAGE_MARKER_PREFIX = "coverage:"
BAR_STATUS_MARKER_PREFIX = "bar-status:"
#: `coverage:` 의 범위 — 원천이 그날 보드 전체를 줬다.
COVERAGE_SCOPE_ALL = "ALL"


class NormalizeError(ValueError):
    """행 계약 위반. 메시지에 리스트 위치와 종목을 담는다."""


class BarConflictError(ValueError):
    """이미 커밋된 봉과 이번 수집이 정정으로 설명되지 않게 갈라진다.

    같은 원천의 정정은 오류가 아니라 `revision` 을 올린 새 행이다(`IMP-50-DATA.md` §9,
    `merge_with_committed`). 이 오류는 그 밖의 셋이다: 다른 원천의 다른 값(이긴 쪽을 고르지 않는다,
    §15) · 커밋된 최신 revision 보다 늦지 않은 수신 시각의 정정 · 같은 키가 두 번. 같은
    (instrument, ts, revision) 을 다른 값으로 다시 쓰면 그 봉을 읽고 내린 과거 결정이 재현되지 않는다.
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
    #: 요청했는데 그날 봉을 받지 못한 종목 → 사유. 종목별로 호출하는 provider 만 채운다 — 보드
    #: 전체를 한 번에 받는 KRX 에는 "요청한 종목 목록"이 없다.
    missing: dict[str, str] = field(default_factory=dict)


@dataclass(frozen=True)
class MergedBars:
    """기존 세대 + 이번 수집을 합친 결과."""

    #: 커밋할 전체 스냅샷, `BARS_KEY_COLUMNS` 순 정렬.
    rows: list[dict[str, Any]]
    #: 이미 커밋돼 있어 첫 관측 `pit_available_at_ns` 를 유지한 행 수.
    carried_pit_rows: int
    #: 이번 수집이 새로 넣은 행 수(새 봉 + 정정 revision). 0 이면 스냅샷이 기존 세대와 같다.
    added_rows: int
    #: 그중 정정 — `"<instrument> <ts_ns>: r<이전> → r<새>, <열>: <이전> → <새>"`, 정렬.
    revised: list[str] = field(default_factory=list)


def _bar_key(row: Mapping[str, Any], what: str) -> tuple[Any, ...]:
    if set(row) != set(BARS_COLUMNS):
        missing = sorted(set(BARS_COLUMNS) - set(row))
        extra = sorted(set(row) - set(BARS_COLUMNS))
        raise NormalizeError(f"{what} 의 열 집합이 bars 계약과 다르다: 누락 {missing} · 잉여 {extra}")
    return tuple(row[column] for column in BARS_KEY_COLUMNS)


#: 봉의 값 — 비교는 표기(정수 틱 + scale)가 아니라 값으로 한다. `7150`@0 과 `71500`@1 은 같은 값이다.
_VALUE_COLUMNS: tuple[str, ...] = ("open", "high", "low", "close", "volume", "turnover", "quality")


def _values(row: Mapping[str, Any]) -> dict[str, Any]:
    scale = int(row["price_scale"])

    def at_scale(raw: Any) -> Decimal | None:
        return None if raw is None else Decimal(int(raw)).scaleb(-scale)

    return {
        "open": at_scale(row["open"]),
        "high": at_scale(row["high"]),
        "low": at_scale(row["low"]),
        "close": at_scale(row["close"]),
        "volume": int(row["volume"]),
        # turnover 는 행의 price_scale 로 적힌다(`stock-host` `lake_daily.rs` 가 그렇게 읽는다).
        "turnover": at_scale(row["turnover"]),
        "quality": row["quality"],
    }


def merge_with_committed(
    committed: Sequence[Mapping[str, Any]],
    fetched: Sequence[Mapping[str, Any]],
) -> MergedBars:
    """이미 커밋된 행과 이번 수집 행의 합집합. lake 세대 = **스냅샷**이기 때문이다.

    파티션이 기간(`D1` = 한 달)이면 같은 파티션에 같은 달의 앞선 거래일이 이미 들어 있다. 다음
    세대에 이번 날짜만 쓰면 그 세대는 앞선 날들을 **지운다** — 세대는 델타가 아니라 스냅샷이다
    (`rust/stock-lake` LakeWriter 와 같은 규약).

    봉 하나(`instrument_id`, `ts_ns`)의 이번 수집 행은 커밋된 **최신 revision** 과 비교한다.

    1. 커밋된 행이 없으면 새 봉이다.
    2. 값(`open…close`·`volume`·`turnover`·`quality` — scale 이 아니라 값으로)이 같으면 재관측이다.
       커밋된 행을 그대로 둔다: `pit_available_at_ns` 는 "이 값이 우리에게 **알려진** 순간"이라 같은
       봉을 다시 받아도 옮겨가지 않고, 원천이 달라도 같은 값이면 같은 사실이다(IMP-50 §15
       EquivalentWithinTolerance, 허용오차 0). 이 규칙이 없으면 단순 재실행이 매번 다른 바이트를
       만든다.
    3. 같은 원천(`source_id`)이 다른 값을 주면 **정정**이다 — 기존 행은 한 글자도 바꾸지 않고
       `revision = 최신 + 1` 행을 이번 수신 시각으로 덧붙인다(IMP-50 §8·§9). 과거 결정이 읽은 행은
       남고, reader 는 알려진 시각까지의 최고 revision 을 고른다(`lake_daily.rs` backfill). 정정의
       수신 시각이 최신 revision 의 것보다 늦지 않으면 정정일 수 없으므로 [`BarConflictError`].
    4. 다른 원천이 다른 값을 주면 [`BarConflictError`] — 두 원천 중 이긴 쪽을 자동으로 고르지
       않는다(IMP-50 §15 MaterialConflict). 누적 커밋은 새 바이트라 lake 의 재시도 검증에 걸리지
       않으므로, 이 검사가 조용한 덮어쓰기를 막는 유일한 지점이다.

    이번 수집 안에서 같은 봉이 두 번 오거나 커밋된 세대에 같은 키가 두 번 있으면 오류다.
    """
    prior: dict[tuple[Any, ...], Mapping[str, Any]] = {}
    latest: dict[tuple[Any, Any], Mapping[str, Any]] = {}
    for index, row in enumerate(committed):
        key = _bar_key(row, f"커밋된 행[{index}]")
        if key in prior:
            raise BarConflictError(f"커밋된 세대에 중복 키가 있다: {key}")
        prior[key] = row
        bar = (row["instrument_id"], row["ts_ns"])
        held = latest.get(bar)
        if held is None or int(row["revision"]) > int(held["revision"]):
            latest[bar] = row

    merged: dict[tuple[Any, ...], Mapping[str, Any]] = dict(prior)
    seen: set[tuple[Any, Any]] = set()
    carried = 0
    added = 0
    revised: list[str] = []
    for index, row in enumerate(fetched):
        key = _bar_key(row, f"rows[{index}]")
        bar = (row["instrument_id"], row["ts_ns"])
        if bar in seen:
            raise BarConflictError(f"rows[{index}]: 이번 수집 안에 같은 봉이 두 번 있다: {bar}")
        seen.add(bar)
        known = latest.get(bar)
        if known is None:
            merged[key] = dict(row)
            added += 1
            continue
        was, now = _values(known), _values(row)
        differing = [column for column in _VALUE_COLUMNS if was[column] != now[column]]
        if not differing:
            carried += 1
            continue
        detail = ", ".join(f"{column}: {was[column]} → {now[column]}" for column in differing)
        if row["source_id"] != known["source_id"]:
            raise BarConflictError(
                f"rows[{index}] {bar} 는 {known['source_id']} 가 커밋한 봉이고 {row['source_id']} 는 "
                f"다른 값을 준다 ({detail}) — 두 원천 중 이긴 쪽을 고르지 않는다"
            )
        if int(row["pit_available_at_ns"]) <= int(known["pit_available_at_ns"]):
            raise BarConflictError(
                f"rows[{index}] {bar}: 정정의 수신 시각 {row['pit_available_at_ns']} 이 "
                f"r{known['revision']} 의 {known['pit_available_at_ns']} 보다 늦지 않다 — 알려지기 "
                "전의 정정은 없다"
            )
        next_revision = int(known["revision"]) + 1
        correction = {**row, "revision": next_revision}
        merged[_bar_key(correction, f"rows[{index}]")] = correction
        latest[bar] = correction
        added += 1
        revised.append(f"{bar[0]} {bar[1]}: r{known['revision']} → r{next_revision}, {detail}")

    return MergedBars(
        rows=[dict(merged[key]) for key in sorted(merged)],
        carried_pit_rows=carried,
        added_rows=added,
        revised=sorted(revised),
    )


# ── 계보 표지: 수집 범위 · 체결 없음 · 결손 ────────────────────────────────


def coverage_marker(timeframe: str, date_iso: str, source_id: str, scope: str) -> str:
    """``coverage:<tf>:<date>:<source_id>:<scope>`` — 그 거래일을 어느 원천이 어떤 범위로 수집했는가.

    `scope` = ``ALL``(보드 전체) 또는 ``LISTED:<n>:<sha256 앞 16자>``(요청한 심볼 목록,
    :func:`listed_scope`). 이 표지가 있는 날의 종목은 셋 중 하나다: 행이 있다(`TRADED`) ·
    `bar-status:` 표지가 있다(`NO_TRADE`·`MISSING`) · 둘 다 없다(그날 원천 목록에 없던 종목 —
    reader 는 결손으로 읽는다). 표지가 없는 날은 수집되지 않은 날이다.
    """
    return f"{COVERAGE_MARKER_PREFIX}{timeframe}:{date_iso}:{source_id}:{scope}"


def listed_scope(symbols: Sequence[str]) -> str:
    """요청 심볼 목록의 범위 표기. 같은 목록이면(순서 무관) 같은 문자열이다."""
    ordered = sorted(set(symbols))
    digest = hashlib.sha256("\n".join(ordered).encode("utf-8")).hexdigest()[:16]
    return f"LISTED:{len(ordered)}:{digest}"


def bar_status_marker(timeframe: str, date_iso: str, instrument_id: str, status: str) -> str:
    """``bar-status:<tf>:<date>:<status>:<instrument_id>`` — 행이 될 수 없는 봉의 상태.

    `instrument_id` 가 마지막인 이유: id 에 `:` 가 들어가도 앞 세 칸으로 잘린다.
    """
    if status not in BAR_STATUSES:
        raise NormalizeError(f"봉 상태 {status!r} 는 {sorted(BAR_STATUSES)} 가 아니다")
    return f"{BAR_STATUS_MARKER_PREFIX}{timeframe}:{date_iso}:{status}:{instrument_id}"


@dataclass(frozen=True)
class BarCoverage:
    """세대 계보에서 읽은 표지."""

    #: (tf, date) → 그날을 수집한 (source_id, scope) 목록, 정렬.
    coverage: dict[tuple[str, str], list[tuple[str, str]]]
    #: (tf, date, instrument_id) → 상태. 같은 봉에 둘 다 있으면 `NO_TRADE` 가 `MISSING` 을 이긴다
    #: (관측한 "없음" > 관측 못 함). 행이 있으면 행(`TRADED`)이 둘 다 이긴다 — 호출자가 행과 대조한다.
    statuses: dict[tuple[str, str, str], str]


def bar_coverage_of(source_revisions: Sequence[str]) -> BarCoverage:
    """계보 → 표지. 형식이 틀린 표지는 조용히 버리지 않고 오류다."""
    coverage: dict[tuple[str, str], list[tuple[str, str]]] = {}
    statuses: dict[tuple[str, str, str], str] = {}
    for entry in source_revisions:
        if entry.startswith(COVERAGE_MARKER_PREFIX):
            parts = entry[len(COVERAGE_MARKER_PREFIX) :].split(":", 3)
            if len(parts) != 4 or not all(parts):
                raise NormalizeError(f"coverage 표지 형식이 틀렸다: {entry!r}")
            tf, day, source, scope = parts
            coverage.setdefault((tf, day), []).append((source, scope))
        elif entry.startswith(BAR_STATUS_MARKER_PREFIX):
            parts = entry[len(BAR_STATUS_MARKER_PREFIX) :].split(":", 3)
            if len(parts) != 4 or not all(parts) or parts[2] not in BAR_STATUSES:
                raise NormalizeError(f"bar-status 표지 형식이 틀렸다: {entry!r}")
            tf, day, status, instrument = parts
            key = (tf, day, instrument)
            if statuses.get(key) != BAR_STATUS_NO_TRADE:
                statuses[key] = status
    for sources in coverage.values():
        sources.sort()
    return BarCoverage(coverage=coverage, statuses=statuses)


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


def session_close_ns(market: str, date_iso: str) -> int:
    """거래일 정규장 완료 시각(UTC ns) — 그날 일봉이 확정되는 가장 이른 순간(조기폐장 제외).

    이보다 앞선 수신은 확정 봉일 수 없다. KIS 는 장중에 그날의 **부분** 일봉을 준다.
    """
    try:
        hour, minute, tz_name = _SESSION_CLOSE[market]
    except KeyError:
        raise NormalizeError(f"마감 시각을 모르는 market: {market}") from None
    day = datetime.strptime(date_iso, "%Y-%m-%d").date()
    local = datetime(day.year, day.month, day.day, hour, minute, tzinfo=ZoneInfo(tz_name))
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
    turnover: int | Decimal | None,
    pit_available_at_ns: int,
    quality: str,
    source_id: str,
    revision: int = 0,
) -> dict[str, Any]:
    """검증된 값들 → `bars` 14 열 dict.

    `prices` 는 `open/high/low/close` 4개이며, `price_scale` 은 넷을 모두 정확히 표현하는 최소
    자릿수로 이 함수가 정한다(행마다 독립 — 열이 행별 scale 을 갖는다).

    `turnover` 는 행의 `price_scale` 로 적힌다(reader 가 그 scale 로 읽는다). `int` 는 이미 그
    scale 의 정수(KRX 원 단위, scale 0)이고, `Decimal` 이면 가격과 함께 scale 을 정한다 — 소수가 있는
    거래대금(US 달러)을 반올림하지 않고 담으려면 scale 이 그 자릿수까지 올라가야 한다.
    """
    missing = {"open", "high", "low", "close"} - set(prices)
    if missing:
        raise NormalizeError(f"{instrument_id}: 가격 누락 {sorted(missing)}")
    scaled = [prices["open"], prices["high"], prices["low"], prices["close"]]
    if isinstance(turnover, Decimal):
        scaled.append(turnover)
    scale = price_scale_of(scaled)
    if isinstance(turnover, Decimal):
        turnover = raw_at_scale(turnover, scale, f"{instrument_id} turnover")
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
    "BAR_STATUSES",
    "BAR_STATUS_MARKER_PREFIX",
    "BAR_STATUS_MISSING",
    "BAR_STATUS_NO_TRADE",
    "COVERAGE_MARKER_PREFIX",
    "COVERAGE_SCOPE_ALL",
    "QUALITY_DEGRADED",
    "QUALITY_HEALTHY",
    "BarConflictError",
    "BarCoverage",
    "MergedBars",
    "NormalizeError",
    "NormalizedBars",
    "bar_coverage_of",
    "bar_status_marker",
    "bars_row",
    "coverage_marker",
    "decimal_of",
    "integer_of",
    "listed_scope",
    "merge_with_committed",
    "price_scale_of",
    "raw_at_scale",
    "session_close_ns",
    "session_open_ns",
]
