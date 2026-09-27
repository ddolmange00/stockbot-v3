"""KOSPI 52주 신고가·신저가 종목 수 — 공포·탐욕 '주가 강도'의 본뜻(`plan/DAT.md` DAT-22 잔여 ①, 산출 판본 3.0.0).

한 거래일 D 의 값:

* 보드 = 그날 KRX 유가증권 일별(`sto/stk_bydd_trd`, `providers.kr.krx_market_context.board_quotes`)의 KOSPI 종목 중
  체결이 있고 전일 대비가 있는 종목. 그날 값(고가·저가·종가·전일 대비)은 그 응답 그대로다.
* 이력 = lake `bars`(`market=KR/tf=D1`)의 **D 이전** 52주(D - 364일 ≤ 날 < D) 일봉 — 원천과 무관하게 봉 하나의 가장
  높은 revision. D 당일과 그 뒤의 봉은 읽지 않는다(미래 값 없음).
* 신고가 = D 고가 > 창 안 고가의 최댓값 · 신저가 = D 저가 < 창 안 저가의 최솟값(같으면 세지 않는다).

행을 쓰는 조건(하나라도 못 미치면 **행 없이** 사유만 남긴다 — 값 없음(MISSING) 행은 첫 수신으로 자리를 잡아 나중의
값을 막으므로 쓰지 않고, 다음 실행이 다시 본다):

1. 창 안의 모든 거래일에 KRX 보드 전체 수집 표지(`coverage:D1:<날>:krx_openapi:ALL`, `scripts/ops/backfill_krx_board.py`
   · `scripts/ops/ingest_daily.py`)가 있다. 거래일 = lake 에 KR 일봉 행(원천 무관 — 이관분·기준지수 포함)이 하나라도 있는 날
   과 이번 실행이 KRX 보드 행을 받은 날의 합 — 적재가 늦은 어제가 창에서 조용히 빠지지 않게.
2. lake 의 첫 거래일이 창 시작 + ``REACH_DAYS`` 안 — 이력이 창을 덮는다.

종목 자격(못 미치면 세지 않고 수만 남긴다 — 행의 ``sample_n`` = 센 종목 수):

* 창 안 봉 수가 창 거래일의 ``MIN_SHARE``(90%) 이상 — 상장 1년 미만·긴 거래정지 종목은 52주 비교가 성립하지 않는다.
* 창 안 이웃한 봉의 종가 비가 KRX 가격제한폭(±30%) 안 — 넘으면 기업행위(분할·병합·무상증자 등)로 가격 기준이 바뀐
  것이다(원가 이력에서 가짜 신저가·신고가가 된다).
* 그날 기준가(종가 - 전일 대비)가 이력의 마지막 종가와 같다 — 다르면 그날 기준가가 조정됐거나(기업행위 효력일) 이력이
  다른 가격 기준이다(이관분 = 수정주가, KRX = 원가: 그 사이에 기업행위가 있던 종목).

잔여(알고 있는 한계): 가격제한폭 안의 작은 기준가 조정(소규모 유상증자 등)이 창 **안쪽**에서 일어난 종목은 거르지
못한다 — 원가 이력에 그 조정만큼의 계단이 남는다. 수정 계수 계층(DAT-13) 전까지의 한계다.

판단 권한 0: 개수만 만든다(점수화는 `kr_fear_greed`).
"""

from __future__ import annotations

import math
from bisect import bisect_left
from collections.abc import Iterable, Mapping
from dataclasses import dataclass, field
from datetime import date, timedelta
from itertools import pairwise
from pathlib import Path

import stockcore

from ..normalize.bars import COVERAGE_SCOPE_ALL, bar_coverage_of, session_open_ns
from ..normalize.features import NormalizedFeatures, feature_row
from ..providers.kr.krx_market_context import BoardQuote

MARKET = "KR"
TIMEFRAME = "D1"
DATASET = "bars"
HIGH_ID = "kr_breadth_kospi_high52w_close"
LOW_ID = "kr_breadth_kospi_low52w_close"
#: 보드 전체를 수집한 원천(`providers.kr.krx_daily.PROVIDER_ID`) — 그 원천의 ALL 표지만 "그날 보드 전체"다.
BOARD_SOURCE = "krx_openapi"
#: 52주 = 364일(D 제외).
WINDOW_DAYS = 364
#: lake 첫 거래일이 창 시작보다 이만큼 늦어도 창을 덮은 것으로 본다(창 시작이 연휴·주말일 수 있다).
REACH_DAYS = 7
#: 종목 창 봉 수 ÷ 창 거래일의 하한.
MIN_SHARE = 0.9
#: KRX 유가증권 가격제한폭(2015-06-15 부터 ±30%).
PRICE_LIMIT = 0.30
#: 제한폭 비교의 부동소수 여유(가격은 원 단위 정수라 비는 정확하다).
RATIO_SLACK = 1e-9
_EPOCH = date(1970, 1, 1).toordinal()
_KST_S = 9 * 3600
_NS = 1_000_000_000


def _ordinal(ts_ns: int) -> int:
    """봉 라벨(그 거래일 개장 시각, UTC ns) → 한국 날짜의 ordinal."""
    return (ts_ns // _NS + _KST_S) // 86_400 + _EPOCH


@dataclass
class _Series:
    """한 종목의 일봉(날짜 오름차순) + 이웃 봉 사이 제한폭 초과의 누적 수."""

    days: list[int]
    highs: list[float]
    lows: list[float]
    closes: list[float]
    #: ``jumps[j]`` = 봉 1..j 중 앞 봉 대비 종가 비가 제한폭 밖인 수(``jumps[0]`` = 0).
    jumps: list[int]


@dataclass
class BarsHistory:
    """lake `bars` KR D1 에서 읽은 것 — 거래일 · 보드 전체 수집일 · 필요한 종목의 봉."""

    trading: set[int] = field(default_factory=set)
    covered: set[int] = field(default_factory=set)
    series: dict[str, _Series] = field(default_factory=dict)
    partitions: int = 0


def _month_starts(start: date, end: date) -> list[date]:
    out = []
    at = date(start.year, start.month, 1)
    while at <= end:
        out.append(at)
        at = date(at.year + (at.month == 12), at.month % 12 + 1, 1)
    return out


def _partition(date_iso: str) -> str:
    domain = stockcore.bars_partition(MARKET, TIMEFRAME, date_iso)
    prefix = f"lake/canonical/{DATASET}/"
    if not domain.startswith(prefix):
        raise RuntimeError(f"bars 파티션 경로가 {prefix} 로 시작하지 않는다: {domain}")
    return domain[len(prefix) :]


def load_history(lake_root: Path, start: date, end: date, wanted: set[str]) -> BarsHistory:
    """`start`~`end`(한국 날짜, 둘 다 포함)를 덮는 월 파티션을 하나씩 읽는다. 격리된 파일이 있으면 그 달의 이력을
    믿을 수 없어 오류다(짧아진 이력으로 세면 신고가·신저가가 부풀어 보인다)."""
    history = BarsHistory()
    raw: dict[str, dict[int, tuple[int, float, float, float]]] = {}
    lo, hi = start.toordinal(), end.toordinal()
    for first in _month_starts(start, end):
        date_iso = first.isoformat()
        partition = _partition(date_iso)
        if stockcore.lake_current_generation(str(lake_root), DATASET, partition) is None:
            continue
        outcome = stockcore.lake_read_bars(str(lake_root), MARKET, TIMEFRAME, date_iso)
        if outcome["quarantined"]:
            raise RuntimeError(
                f"bars {partition} generation {outcome['generation']} 에 격리된 파일이 있다 — "
                "짧아진 이력으로 52주 비교를 하지 않는다"
            )
        history.partitions += 1
        coverage = bar_coverage_of(outcome["source_revisions"])
        for (timeframe, day_iso), sources in coverage.coverage.items():
            if timeframe == TIMEFRAME and (BOARD_SOURCE, COVERAGE_SCOPE_ALL) in sources:
                history.covered.add(date.fromisoformat(day_iso).toordinal())
        for row in outcome["rows"]:
            day = _ordinal(int(row["ts_ns"]))
            if not lo <= day <= hi:
                continue
            history.trading.add(day)
            symbol = str(row["instrument_id"])
            if symbol not in wanted:
                continue
            scale = 10 ** int(row["price_scale"])
            revision = int(row["revision"])
            points = raw.setdefault(symbol, {})
            held = points.get(day)
            if held is None or revision > held[0]:
                points[day] = (
                    revision,
                    int(row["high"]) / scale,
                    int(row["low"]) / scale,
                    int(row["close"]) / scale,
                )
        del outcome
    low_ratio, high_ratio = 1.0 - PRICE_LIMIT - RATIO_SLACK, 1.0 + PRICE_LIMIT + RATIO_SLACK
    for symbol, points in raw.items():
        days = sorted(points)
        closes = [points[d][3] for d in days]
        jumps = [0]
        for previous, current in pairwise(closes):
            ratio = current / previous if previous > 0 else math.inf
            jumps.append(jumps[-1] + (not low_ratio <= ratio <= high_ratio))
        history.series[symbol] = _Series(
            days=days,
            highs=[points[d][1] for d in days],
            lows=[points[d][2] for d in days],
            closes=closes,
            jumps=jumps,
        )
    return history


@dataclass(frozen=True)
class DayCount:
    """한 거래일의 셈."""

    highs: int
    lows: int
    counted: int
    short: int
    jumped: int
    rebased: int
    window_sessions: int


def count_day(
    day: date, quotes: Iterable[BoardQuote], history: BarsHistory, board_days: set[int]
) -> tuple[DayCount | None, str]:
    """(셈, 사유). 창이 조건을 못 채우면 셈 없이 사유만."""
    d = day.toordinal()
    start = d - WINDOW_DAYS
    sessions = sorted(x for x in history.trading | board_days if start <= x < d)
    if not sessions:
        return None, f"{day}: 52주 창 안 거래일이 lake 에 없다"
    uncovered = [x for x in sessions if x not in history.covered]
    if uncovered:
        return None, (
            f"{day}: 52주 창 거래일 {len(sessions)}일 중 KRX 보드 전체 수집이 없는 날 {len(uncovered)}일"
            f"({date.fromordinal(uncovered[0])}~{date.fromordinal(uncovered[-1])}) — bars 보드 백필"
            "(`scripts/ops/backfill_krx_board.py`)·매일 적재 뒤 다음 실행이 다시 본다"
        )
    known = min(history.trading | board_days)
    if known > start + REACH_DAYS:
        return None, (
            f"{day}: lake bars 이력이 52주 창을 덮지 않는다(첫 거래일 {date.fromordinal(known)}"
            f" > 창 시작 {date.fromordinal(start)})"
        )
    need = math.ceil(MIN_SHARE * len(sessions))
    highs = lows = counted = short = jumped = rebased = 0
    for quote in quotes:
        series = history.series.get(quote.symbol)
        if series is None:
            short += 1
            continue
        i0 = bisect_left(series.days, start)
        i1 = bisect_left(series.days, d)
        if i1 - i0 < need:
            short += 1
            continue
        if series.jumps[i1 - 1] - series.jumps[i0] > 0:
            jumped += 1
            continue
        last = series.closes[i1 - 1]
        base = float(quote.close - quote.change)
        if abs(base - last) > 1e-6 * max(1.0, abs(last)):
            rebased += 1
            continue
        counted += 1
        if float(quote.high) > max(series.highs[i0:i1]):
            highs += 1
        if float(quote.low) < min(series.lows[i0:i1]):
            lows += 1
    return (
        DayCount(highs, lows, counted, short, jumped, rebased, len(sessions)),
        "",
    )


def derive_rows(
    lake_root: Path, quotes_by_day: Mapping[str, list[BoardQuote]], now_ns: int
) -> NormalizedFeatures:
    """거래일(`YYYY-MM-DD`) → 그날 KOSPI 보드 → 신고가·신저가 행. 행의 ``available_at_ns`` = 지금(산출 시각 — 이력을
    읽은 순간이 값이 알려진 순간이다)."""
    report = NormalizedFeatures()
    days = sorted(quotes_by_day)
    if not days:
        return report
    first, last = date.fromisoformat(days[0]), date.fromisoformat(days[-1])
    wanted = {quote.symbol for quotes in quotes_by_day.values() for quote in quotes}
    history = load_history(
        lake_root, first - timedelta(days=WINDOW_DAYS), last - timedelta(days=1), wanted
    )
    board_days = {date.fromisoformat(day).toordinal() for day in days if quotes_by_day[day]}
    for day_iso in days:
        quotes = quotes_by_day[day_iso]
        if not quotes:
            continue
        counted, reason = count_day(date.fromisoformat(day_iso), quotes, history, board_days)
        if counted is None:
            report.skipped.append(f"{HIGH_ID}·{LOW_ID} {reason}")
            continue
        if not counted.counted:
            report.skipped.append(
                f"{HIGH_ID}·{LOW_ID} {day_iso}: 셀 수 있는 종목 0개(이력 부족 {counted.short} · 가격 불연속"
                f" {counted.jumped} · 기준가 불일치 {counted.rebased}) — 행 없음"
            )
            continue
        at = session_open_ns(MARKET, day_iso)
        for feature_id, value in ((HIGH_ID, counted.highs), (LOW_ID, counted.lows)):
            report.rows.append(
                feature_row(
                    MARKET,
                    feature_id,
                    at,
                    now_ns,
                    kind="QTY",
                    raw=value,
                    scale=0,
                    sample_n=counted.counted,
                )
            )
        excluded = counted.short + counted.jumped + counted.rebased
        if excluded:
            report.skipped.append(
                f"{HIGH_ID}·{LOW_ID} {day_iso}: 보드 {counted.counted + excluded}종목 중 {excluded}종목은 세지 않음"
                f"(52주 이력 {WINDOW_DAYS}일 창 거래일 {counted.window_sessions}일의 90% 미만 {counted.short} ·"
                f" 가격제한폭 밖 불연속 {counted.jumped} · 기준가 ≠ 이력 마지막 종가 {counted.rebased})"
            )
    return report


__all__ = [
    "BOARD_SOURCE",
    "HIGH_ID",
    "LOW_ID",
    "MIN_SHARE",
    "PRICE_LIMIT",
    "WINDOW_DAYS",
    "BarsHistory",
    "DayCount",
    "count_day",
    "derive_rows",
    "load_history",
]
