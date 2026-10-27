"""raw 응답 → `bars` 14 열 dict (`rust/stock-domain/src/arrow_schema.rs::bars_schema`).

이 모듈은 bars **계약**만 안다. provider 별 필드 이름은 호출자가 넘긴다.

계산은 Rust 가 소유한다(STR-25 S6): 가격 scale·정수 틱(`bars_row`), 스냅샷 병합(`merge_with_committed`),
계보 표지와 그 해석은 `stock_data::bars_ingest`(`stockcore.bars_*`)다. 여기 남는 것은 원문 문자열 파싱
(`decimal_of`·`integer_of` — 원천 형식이다), 거래소 달력(`session_open_ns`), 결과 형식(dataclass)과 오류
클래스뿐이다. 파이썬 원본과 행·바이트·메시지가 같다는 것은 `rust/stock-data/tests/golden_bars_ingest.rs`
(`fixtures/bars_ingest_parity.json`)가 고정한다.

정규화 규칙은 다음과 같다.

1. **가격은 정수 틱 + `price_scale`** 이다. 원문이 문자열이므로 `Decimal` 로 필요한 소수 자릿수를
   정확히 세고 정수로 옮긴다 — `float` 를 거치면 반올림이 어디서 생겼는지 증명할 수 없다.
2. **`ts_ns` 는 실제 거래소 달력의 정규장 개장 시각**이다. 봉 라벨은 구간 시작
   (`stock_data::resample::BarLabel::Start`)이고, 날짜만 아는 값을 00:00 으로 찍는 것은 금지다
   (`plan/impl/IMP-50-DATA.md` §13). `sessions.py`가 KR/XKRX·US/XNYS 달력으로 휴장일,
   특별 개장, DST와 조기 마감을 판정한다. 달력이 지원하지 않는 날짜는 거부한다.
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

from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from decimal import Decimal, InvalidOperation
from typing import Any, TypeVar

import stockcore

from .sessions import SessionError, session_bounds_ns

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


#: `stockcore` 커널 오류(`ValueError(kind, message)`)의 종류 → 원래 예외 클래스.
_KERNEL_ERRORS: dict[str, Callable[[str], Exception]] = {
    "NormalizeError": NormalizeError,
    "BarConflictError": BarConflictError,
    "RuntimeError": RuntimeError,
    "InvalidOperation": lambda _message: InvalidOperation([InvalidOperation]),
}

_T = TypeVar("_T")


def call_kernel(function: Callable[..., _T], *args: Any, **kwargs: Any) -> _T:
    """`stockcore` 봉 적재 커널을 부르고, 그 오류를 원래 예외 클래스로 되돌린다.

    커널은 실패를 `ValueError((종류, 메시지))` 로 올린다(`rust/stock-py/src/bars_io.rs`). 호출자는
    파이썬 원본 때와 같은 `NormalizeError`·`BarConflictError`·`RuntimeError`·`decimal.InvalidOperation`
    을 같은 메시지로 받는다. 그 밖의 예외(달력 콜백의 `NormalizeError` 등)는 그대로 올라간다.
    """
    try:
        return function(*args, **kwargs)
    except ValueError as exc:
        if len(exc.args) == 2 and exc.args[0] in _KERNEL_ERRORS:
            raise _KERNEL_ERRORS[exc.args[0]](exc.args[1]) from None
        raise


#: ``NormalizedBars.missing`` reason prefix of an instrument row the provider sent damaged (a provider's
#: ``malformed_as_missing``) — what ``ingest_bars`` counts as a malformed row (review E4-3).
MALFORMED_REASON_PREFIX = "손상된 행 — "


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
    #: 행을 하나도 주지 않은 응답(보드)의 endpoint — 한 보드가 빈 날은 '보드 전체를 덮었다'가 아니다
    #: (review E4-1): ``ingest_bars`` 는 그날 coverage 표지를 쓰지 않고 부분(4)으로 끝낸다.
    empty_sources: list[str] = field(default_factory=list)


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


def merge_with_committed(
    committed: Sequence[Mapping[str, Any]],
    fetched: Sequence[Mapping[str, Any]],
) -> MergedBars:
    """이미 커밋된 행과 이번 수집 행의 합집합. lake 세대 = **스냅샷**이기 때문이다.

    규칙(`stock_data::bars_ingest::merge`): 봉 하나(`instrument_id`, `ts_ns`)의 이번 수집 행을 커밋된
    **최신 revision** 과 비교한다 — 커밋된 행이 없으면 새 봉 · 값(가격·거래량·거래대금·품질, scale 이 아니라
    값으로)이 같으면 재관측(커밋된 행과 첫 `pit_available_at_ns` 유지, 원천 무관) · 같은 원천의 다른 값은
    정정(`revision = 최신 + 1`, 수신 시각이 최신 revision 보다 늦어야 한다) · 다른 원천의 다른 값은
    [`BarConflictError`](이긴 쪽을 고르지 않는다) — 단 커밋된 최신 revision 이 이관 수정주가
    (`MIGRATED_SOURCES`: yfinance · `kis_us_daily_history`)이고 이번 행이 원가 원천이면 그 봉의 정정이다
    (대표님 2026-10-11 C0 — 원래 행은 그대로, 받기 전 시점은 이관 값). 같은 봉이 이번 수집에 두 번 · 커밋된 세대에 같은 키가
    두 번이면 오류다. 반환 행은 호출자 dict 의 사본이다.
    """
    out = call_kernel(stockcore.bars_merge, committed, fetched)
    return MergedBars(
        rows=out["rows"],
        carried_pit_rows=out["carried_pit_rows"],
        added_rows=out["added_rows"],
        revised=out["revised"],
    )


# ── 계보 표지: 수집 범위 · 체결 없음 · 결손 ────────────────────────────────


def coverage_marker(timeframe: str, date_iso: str, source_id: str, scope: str) -> str:
    """``coverage:<tf>:<date>:<source_id>:<scope>`` — 그 거래일을 어느 원천이 어떤 범위로 수집했는가.

    `scope` = ``ALL``(보드 전체) 또는 ``LISTED:<n>:<sha256 앞 16자>``(요청한 심볼 목록,
    :func:`listed_scope`). 이 표지가 있는 날의 종목은 셋 중 하나다: 행이 있다(`TRADED`) ·
    `bar-status:` 표지가 있다(`NO_TRADE`·`MISSING`) · 둘 다 없다(그날 원천 목록에 없던 종목 —
    reader 는 결손으로 읽는다). 표지가 없는 날은 수집되지 않은 날이다.
    """
    return stockcore.bars_coverage_marker(timeframe, date_iso, source_id, scope)


def listed_scope(symbols: Sequence[str]) -> str:
    """요청 심볼 목록의 범위 표기. 같은 목록이면(순서 무관) 같은 문자열이다."""
    return stockcore.bars_listed_scope(list(symbols))


def bar_status_marker(timeframe: str, date_iso: str, instrument_id: str, status: str) -> str:
    """``bar-status:<tf>:<date>:<status>:<instrument_id>`` — 행이 될 수 없는 봉의 상태.

    `instrument_id` 가 마지막인 이유: id 에 `:` 가 들어가도 앞 세 칸으로 잘린다.
    """
    return call_kernel(stockcore.bars_status_marker, timeframe, date_iso, instrument_id, status)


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
    coverage, statuses = call_kernel(stockcore.bars_coverage_of, list(source_revisions))
    return BarCoverage(
        coverage={(tf, day): [tuple(s) for s in sources] for tf, day, sources in coverage},
        statuses={(tf, day, instrument): status for tf, day, instrument, status in statuses},
    )


def session_open_ns(market: str, date_iso: str) -> int:
    """달력의 실제 거래일 정규장 개장(UTC ns), 특수 개장일 포함."""
    try:
        return session_bounds_ns(market, date_iso)[0]
    except SessionError as exc:
        raise NormalizeError(str(exc)) from exc


def session_close_ns(market: str, date_iso: str) -> int:
    """달력의 실제 거래일 정규장 완료(UTC ns), 조기폐장 포함."""
    try:
        return session_bounds_ns(market, date_iso)[1]
    except SessionError as exc:
        raise NormalizeError(str(exc)) from exc


#: 잠정 일봉 규칙(`rust/stock-data/src/volume_basis.rs` ``PROVISIONAL_DAILY`` · ``DAILY_FINAL_AFTER_CLOSE_NS`` 와 같다):
#: 이 원천·시장의 D1 행은 정규장 마감 + 15시간(US 16:00 ET 마감 → 다음 날 07:00 ET) 전에 받으면 아직 그 세션의
#: 봉이 아니다 — KIS ``HHDFS76240000`` 은 애프터마켓 도중 체결까지 센 누적값을 준다(2026-10-21..26 실측: 07:00/07:15
#: KST 수신분 14,866 쌍 중 8,759 가 20:20 KST 확정분과 달랐고 3,487 은 100bp 넘게, 10-26 고가가 확정보다 높은 종목
#: 539 · 저가가 낮은 종목 626). KR 은 여기 없다 — KRX 보드는 다음 날 아침, KIS 지수는 18:30 KST 뒤에만 받는다(SB-66).
PROVISIONAL_DAILY: frozenset[tuple[str, str]] = frozenset({("kis_overseas_dailyprice", "US")})
DAILY_FINAL_AFTER_CLOSE_NS = 15 * 3_600_000_000_000


def daily_final_ns(market: str, date_iso: str) -> int:
    """그 거래일 D1 이 확정되는 시각(UTC ns) = 달력의 정규장 완료(조기폐장 포함) + 15시간."""
    return session_close_ns(market, date_iso) + DAILY_FINAL_AFTER_CLOSE_NS


def daily_quality(
    source_id: str, market: str, date_iso: str, fetched_at_ns: int, quality: str
) -> str:
    """받은 시각으로 가른 D1 행의 품질 — 잠정 규칙의 원천·시장이 확정 전에 받은 행은 ``HEALTHY`` 가 아니라
    ``DEGRADED`` 다(이미 ``DEGRADED`` 면 그대로). 확정 뒤 수신 · 다른 원천 · KR 은 받은 품질 그대로.

    러너는 이 표지(``DEGRADED`` + 확정 전 수신)인 행을 그 세션의 봉으로 읽지 않는다(`lake_daily.rs` "A provisional
    row") — 20:20 KST 확정 실행이 같은 값을 받아도 ``HEALTHY`` 라 값이 달라 ``revision + 1`` 로 남고, 그 행부터 읽는다."""
    if (source_id, market) not in PROVISIONAL_DAILY or quality != QUALITY_HEALTHY:
        return quality
    return QUALITY_DEGRADED if fetched_at_ns < daily_final_ns(market, date_iso) else quality


def decimal_of(text: str, what: str) -> Decimal:
    """`"1,234.5"` → `Decimal("1234.5")`. 비수치는 오류(0 대체 금지)."""
    cleaned = text.replace(",", "").strip()
    if not cleaned:
        raise NormalizeError(f"{what} 가 비어 있다")
    try:
        return Decimal(cleaned)
    except InvalidOperation:
        raise NormalizeError(f"{what} 가 수치가 아니다: {text!r}") from None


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
    자릿수다(행마다 독립 — 열이 행별 scale 을 갖는다, `stock_data::bars_ingest::rows`).

    `turnover` 는 행의 `price_scale` 로 적힌다(reader 가 그 scale 로 읽는다). `int` 는 이미 그
    scale 의 정수(KRX 원 단위, scale 0)이고, `Decimal` 이면 가격과 함께 scale 을 정한다 — 소수가 있는
    거래대금(US 달러)을 반올림하지 않고 담으려면 scale 이 그 자릿수까지 올라가야 한다.
    """
    missing = {"open", "high", "low", "close"} - set(prices)
    if missing:
        raise NormalizeError(f"{instrument_id}: 가격 누락 {sorted(missing)}")
    decimal_turnover = isinstance(turnover, Decimal)
    ticks, scale, turnover_ticks = call_kernel(
        stockcore.bars_ticks,
        instrument_id,
        [str(prices["open"]), str(prices["high"]), str(prices["low"]), str(prices["close"])],
        str(turnover) if decimal_turnover else None,
    )
    return {
        "instrument_id": instrument_id,
        "market": market,
        "ts_ns": ts_ns,
        "open": ticks[0],
        "high": ticks[1],
        "low": ticks[2],
        "close": ticks[3],
        "price_scale": scale,
        "volume": volume,
        "turnover": turnover_ticks if decimal_turnover else turnover,
        "pit_available_at_ns": pit_available_at_ns,
        "quality": quality,
        "source_id": source_id,
        "revision": revision,
    }


__all__ = [
    "BARS_COLUMNS",
    "BARS_KEY_COLUMNS",
    "BAR_STATUSES",
    "BAR_STATUS_MARKER_PREFIX",
    "BAR_STATUS_MISSING",
    "BAR_STATUS_NO_TRADE",
    "COVERAGE_MARKER_PREFIX",
    "COVERAGE_SCOPE_ALL",
    "DAILY_FINAL_AFTER_CLOSE_NS",
    "PROVISIONAL_DAILY",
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
    "call_kernel",
    "coverage_marker",
    "daily_final_ns",
    "daily_quality",
    "decimal_of",
    "integer_of",
    "listed_scope",
    "merge_with_committed",
    "session_close_ns",
    "session_open_ns",
]
